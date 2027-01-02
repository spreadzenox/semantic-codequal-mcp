//! What a grammar cannot read may be right all the same: newer than it, or a form it does not know. The language itself,
//! when it is on this machine, is asked before anything is said. The text comes from a project that nobody has to trust:
//! nothing of it is loaded or run.
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A write waits for the answer.
pub const MOST: Duration = Duration::from_secs(1);
const PARSE: &str = "import ast, sys; ast.parse(sys.stdin.buffer.read())";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Answer {
    Right,
    Wrong,
    Late,
    /// It failed itself.
    None,
    /// No such program here, or none that only reads this language.
    Nobody,
}

/// Whether a text that our grammar does not read whole may be told as such: not when its language reads it, nor when that
/// was asked and gave no answer before `until`.
pub fn may_be_told(root: &Path, path: &str, text: &str, until: Instant) -> bool {
    told_by(root, path, text, until) == Some(true)
}

/// The same; `None` when the time was over before the language answered.
pub fn told_by(root: &Path, path: &str, text: &str, until: Instant) -> Option<bool> {
    match ask(root, &std::env::var_os("PATH").unwrap_or_default(), path, text, until) {
        Answer::Late => None,
        other => Some(matches!(other, Answer::Wrong | Answer::Nobody)),
    }
}

/// How to ask a language: its programs, what they are given, the file that they read or none for the standard input, and
/// how they end when they refuse.
type Way = (&'static [&'static str], &'static [&'static str], Option<&'static str>, i32);

fn ask(root: &Path, path_of_all: &OsStr, path: &str, text: &str, until: Instant) -> Answer {
    let told = sci_langs::script::told(path, text);
    let end = told.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("", |n| n.1);
    // Ending in these two, a file is of its kind whatever a `package.json` says.
    const OLD: Way = (&["node"], &["--check"], Some("text.cjs"), 1);
    const NEW: Way = (&["node"], &["--check"], Some("text.mjs"), 1);
    let ways: &[Way] = match end {
        // Without `site`: an installed package may have it load a project.
        "py" | "pyi" => &[(&["python3", "python"], &["-I", "-S", "-W", "ignore", "-c", PARSE], None, 1)],
        "rb" | "rake" => &[(&["ruby"], &["--disable=gems,rubyopt", "-c"], None, 1)],
        "php" => &[(&["php"], &["-n", "-l"], None, 255)],
        "cjs" => &[OLD],
        "mjs" => &[NEW],
        "js" => &[OLD, NEW],
        _ => return Answer::Nobody,
    };
    let folders = outside(root, path_of_all);
    let mut last = Answer::Nobody;
    for (names, flags, file, refuses) in ways {
        let Some(program) = known(root, &folders, names) else { return Answer::Nobody };
        last = one(&program, flags, *file, *refuses, &folders, text, until);
        if last != Answer::Wrong {
            break;
        }
    }
    last
}

/// The folders of PATH but those of the project, or of the repository around it.
fn outside(root: &Path, path: &OsStr) -> OsString {
    let top = root.ancestors().filter(|a| a.join(".git").exists()).last().unwrap_or(root);
    let kept = std::env::split_paths(path).filter(|f| f.is_absolute()).filter_map(|f| f.canonicalize().ok()).filter(|f| !f.starts_with(top) && !f.starts_with(root));
    std::env::join_paths(kept).unwrap_or_default()
}

/// The full path of the first of these programs, looked for once. One that is a link into the project is not taken.
fn known(root: &Path, folders: &OsStr, names: &[&'static str]) -> Option<PathBuf> {
    type Known = HashMap<(PathBuf, OsString, &'static str), Option<PathBuf>>;
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let mut known = KNOWN.get_or_init(Mutex::default).lock().ok()?;
    let find = || {
        let all = names.iter().flat_map(|n| std::env::split_paths(folders).map(move |f| f.join(format!("{n}{}", std::env::consts::EXE_SUFFIX))));
        all.into_iter().find(|p| p.is_file() && p.canonicalize().is_ok_and(|to| to.parent().is_some_and(|to| !outside(root, to.as_os_str()).is_empty())))
    };
    known.entry((root.to_owned(), folders.to_owned(), names[0])).or_insert_with(find).clone()
}

fn one(program: &Path, flags: &[&str], file: Option<&str>, refuses: i32, folders: &OsStr, text: &str, until: Instant) -> Answer {
    // Private to this user, empty but for the text, and gone after.
    let Ok(folder) = tempfile::Builder::new().prefix("sci-read-").tempdir() else { return Answer::None };
    let at = folder.path().join(file.unwrap_or("text"));
    // Ruby takes options from this line, `-r` among them.
    let bare = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = if bare.starts_with("#!") { &bare[bare.find('\n').unwrap_or(bare.len())..] } else { text };
    if std::fs::write(&at, text).is_err() {
        return Answer::None;
    }
    let mut command = Command::new(program);
    // Nothing that is set around us: each of these languages has a variable that loads code.
    command.args(flags).current_dir(folder.path()).env_clear().env("PATH", folders).env("PWD", folder.path()).env("LC_ALL", "C.UTF-8");
    for name in ["HOME", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    match file {
        Some(_) => command.arg(&at).stdin(Stdio::null()),
        None => match File::open(&at) {
            Ok(text) => command.stdin(text),
            Err(_) => return Answer::None,
        },
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let Ok(mut child) = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return Answer::None };
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Answer::Right,
            Ok(Some(status)) => return if status.code() == Some(refuses) { Answer::Wrong } else { Answer::None },
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            other => {
                stop(&mut child);
                return if other.is_ok() { Answer::Late } else { Answer::None };
            }
        }
    }
}

/// With what it started.
fn stop(child: &mut Child) {
    if cfg!(unix) {
        let _ = Command::new("/bin/kill").args(["-KILL", "--", &format!("-{}", child.id())]).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(root: &Path, path: &str, text: &str) -> Answer {
        // A runner may be slow: what is measured here is the answer.
        ask(root, &std::env::var_os("PATH").unwrap_or_default(), path, text, Instant::now() + 20 * MOST)
    }

    /// Said, so that a run shows which languages it asked.
    fn here(root: &Path, name: &'static str) -> bool {
        let found = known(root, &outside(root, &std::env::var_os("PATH").unwrap_or_default()), &[name]);
        eprintln!("asked: {name} {found:?}");
        found.is_some()
    }

    #[test]
    fn the_language_itself_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let of = |path: &str, text: &str| asked(&root, path, text);
        assert_eq!(of("a.rs", "fn main() {}"), Answer::Nobody);
        if here(&root, "python3") {
            assert_eq!([of("a.py", "x: int = 1\n"), of("bin/a", "#!/usr/bin/env python3\nprint(1)\n"), of("a.py", "def a(:\n")], [Answer::Right, Answer::Right, Answer::Wrong]);
        }
        if here(&root, "node") {
            assert_eq!([of("a.js", "const a = require('b');\nreturn a;\n"), of("a.js", "import a from 'b';\nawait a;\n"), of("a.js", "import a frm 'b';\n")], [Answer::Right, Answer::Right, Answer::Wrong]);
        }
        if here(&root, "ruby") {
            assert_eq!([of("a.rb", "def a(x)\n  \"é\"\nend\n"), of("a.rb", "def a(\n")], [Answer::Right, Answer::Wrong]);
        }
        if here(&root, "php") {
            assert_eq!([of("a.php", "<?php\nfunction a() { return 1; }\n"), of("a.php", "<?php\nfunction a( {\n")], [Answer::Right, Answer::Wrong]);
        }
    }

    /// Each of these is right, so it is read to its end, and would leave a mark if anything of it ran.
    #[test]
    fn nothing_of_the_text_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mark = root.join("ran");
        let m = mark.display();
        std::fs::write(root.join("load.rb"), format!("File.write('{m}', 'x')\n")).unwrap();
        for (name, path, text) in [
            ("python3", "a.py", format!("open('{m}', 'w').write('x')\n")),
            ("node", "a.js", format!("require('fs').writeFileSync('{m}', 'x');\n")),
            ("node", "a.mjs", format!("import fs from 'fs';\nfs.writeFileSync('{m}', 'x');\n")),
            ("ruby", "a.rb", format!("BEGIN {{ File.write('{m}', 'x') }}\nFile.write('{m}', 'x')\nEND {{ File.write('{m}', 'x') }}\n")),
            ("ruby", "a.rb", format!("#!/usr/bin/env ruby -r{}\nputs 1\n", root.join("load.rb").display())),
            ("ruby", "a.rb", format!("\u{feff}#!/usr/bin/ruby -r{}\nputs 1\n", root.join("load.rb").display())),
            ("php", "a.php", format!("<?php\nfile_put_contents('{m}', 'x');\n")),
        ] {
            if here(&root, name) {
                assert_eq!(asked(&root, path, &text), Answer::Right, "{text}");
                assert!(!mark.exists(), "{text}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_of_the_project_is_not_taken_and_a_slow_one_gives_no_answer() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (root, other) = (dir.path().canonicalize().unwrap(), other.path().canonicalize().unwrap());
        let program = |at: &Path, does: &str| {
            // Written by another program: a test beside this one that starts one while we write would keep the file busy.
            assert!(Command::new("/bin/sh").args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\""]).arg(at).arg(does).status().unwrap().success());
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let mark = root.join("ran");
        for folder in ["bin", ".git", "part"] {
            std::fs::create_dir(root.join(folder)).unwrap();
        }
        program(&root.join("bin/ruby"), &format!("echo x > '{}'", mark.display()));
        let soon = || Instant::now() + MOST;
        let of = |root: &Path, folder: &Path| ask(root, folder.as_os_str(), "a.rb", "a\n", soon());
        assert_eq!(of(&root, &root.join("bin")), Answer::Nobody);
        assert_eq!(of(&root.join("part"), &root.join("bin")), Answer::Nobody, "the repository around");
        std::fs::create_dir(other.join("links")).unwrap();
        symlink(root.join("bin/ruby"), other.join("links/ruby")).unwrap();
        assert_eq!(of(&root, &other.join("links")), Answer::Nobody, "a link into the project");
        assert!(!mark.exists());
        for (folder, does, answer) in [("late", "/bin/sleep 30", Answer::Late), ("fails", "exit 3", Answer::None), ("no", "exit 1", Answer::Wrong), ("yes", "exit 0", Answer::Right)] {
            std::fs::create_dir(other.join(folder)).unwrap();
            program(&other.join(folder).join("ruby"), does);
            let began = Instant::now();
            // A busy machine starts a program late: only the one that is to be late has a short time.
            let until = began + if answer == Answer::Late { MOST } else { 20 * MOST };
            assert_eq!(ask(&root, other.join(folder).as_os_str(), "a.rb", "a\n", until), answer, "{folder}");
            assert!(began.elapsed() < 20 * MOST, "{folder}");
        }
    }
}
