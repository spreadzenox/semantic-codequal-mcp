//! The compilers already on this machine, asked about a correction before it is
//! given: in a copy of the project, before and after. What fails with it and
//! not without it is not given. Unless the user asks for more (`--check auto`),
//! none of them runs anything that the project holds: no build script, no macro,
//! no plugin, no program of its `node_modules`.
mod copy;
mod own;
mod tools;

pub use own::{may_be_told, told_by, MOST};

use crate::trial::Files;
use copy::Copy;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};
use tools::{Job, Said};

/// One command, when nobody asked for a compiler: an agent waits for the answer.
const SHORT: Duration = Duration::from_secs(60);
/// One command when somebody did: it may have to build what the project needs.
const LONG: Duration = Duration::from_secs(900);
/// All the commands of one answer that nobody asked for.
const ALL: Duration = Duration::from_secs(180);

pub enum Verdict {
    /// By what, in words.
    Right(String),
    Wrong { by: &'static str, said: String },
    /// No tool could tell, and why.
    Unknown(String),
}

impl Verdict {
    /// What to say with the correction.
    pub fn told(&self) -> String {
        match self {
            Verdict::Right(by) => format!("{by}; no test has run"),
            Verdict::Wrong { by, said } => format!("{by} refuses it: {said}"),
            Verdict::Unknown(why) => format!("not compiled, {why}: build and test after it"),
        }
    }
}

pub struct Checker<'a> {
    root: &'a Path,
    /// Whether what the project holds may run.
    auto: bool,
    copy: Option<Copy>,
    /// What each command said without the correction.
    before: BTreeMap<Job, Result<Said, String>>,
    /// And with the last one.
    after: Vec<(Job, Result<Said, String>)>,
    pub spent: Duration,
}

impl<'a> Checker<'a> {
    pub fn new(root: &'a Path, auto: bool) -> Self {
        Self { root, auto, copy: None, before: BTreeMap::new(), after: Vec::new(), spent: Duration::ZERO }
    }

    /// `old`: what the files hold, `new`: what they are to hold.
    pub fn judge(&mut self, old: &Files, new: &Files) -> Verdict {
        let start = Instant::now();
        // A disk that is full says nothing of the correction.
        let out = self.judged(&self.relative(old), &self.relative(new)).unwrap_or_else(|why| Verdict::Unknown(why.to_string()));
        self.spent += start.elapsed();
        out
    }

    /// The last correction is written: the next comes on top of it.
    pub fn keep(&mut self, new: &Files) -> io::Result<()> {
        let new = self.relative(new);
        // Another command may read these files too.
        self.before.retain(|job, _| !job.tool.whole() && new.iter().all(|(path, _)| !job.files.contains(path)));
        self.before.extend(std::mem::take(&mut self.after));
        self.copy.as_ref().map_or(Ok(()), |copy| copy.put(&new))
    }

    fn relative(&self, files: &Files) -> Vec<(String, Option<String>)> {
        files.iter().filter_map(|(at, text)| Some((at.strip_prefix(self.root).ok()?.to_str()?.replace('\\', "/"), text.clone()))).collect()
    }

    fn judged(&mut self, old: &[(String, Option<String>)], new: &[(String, Option<String>)]) -> io::Result<Verdict> {
        self.after.clear();
        if !self.auto && self.spent > ALL {
            return Ok(Verdict::Unknown("the time for compilers is over".into()));
        }
        let paths: BTreeSet<String> = new.iter().map(|f| f.0.clone()).collect();
        let jobs = match tools::jobs(self.root, &paths, self.auto) {
            Ok(jobs) => jobs,
            Err(why) => return Ok(Verdict::Unknown(why)),
        };
        if self.copy.is_none() {
            self.copy = Some(Copy::new(self.root)?);
        }
        let copy = self.copy.as_mut().expect("made above");
        if jobs.iter().any(|j| j.tool.whole()) {
            if let Err(why) = copy.fill()? {
                return Ok(Verdict::Unknown(why));
            }
        }
        copy.put(old)?;
        let most = if self.auto { LONG } else { SHORT };
        for job in &jobs {
            if !self.before.contains_key(job) {
                let said = job.run(copy, most)?;
                self.before.insert(job.clone(), said);
            }
            match &self.before[job] {
                Err(why) => return Ok(Verdict::Unknown(why.clone())),
                Ok(said) if !said.right && !said.whole => return Ok(Verdict::Unknown(format!("{} fails without it too ({})", job.tool.name(), said.first))),
                Ok(_) => {}
            }
        }
        copy.put(new)?;
        let verdict = self.compare(&jobs, most);
        self.copy.as_ref().expect("made above").put(old)?;
        verdict
    }

    fn compare(&mut self, jobs: &[Job], most: Duration) -> io::Result<Verdict> {
        let (mut by, mut unknown) = (BTreeSet::new(), None);
        for job in jobs {
            let said = job.run(self.copy.as_ref().expect("made by the caller"), most)?;
            let before = self.before[job].as_ref().expect("looked at by the caller");
            match &said {
                Err(why) => unknown = Some(why.clone()),
                Ok(now) if now.right => {
                    by.insert(job.tool.praise().to_owned());
                }
                Ok(now) => match now.errors.difference(&before.errors).next() {
                    Some(new) => return Ok(Verdict::Wrong { by: job.tool.name(), said: new.clone() }),
                    None => {
                        by.insert(format!("{}, which has {} other things to say without it too", job.tool.praise(), now.errors.len()));
                    }
                },
            }
            self.after.push((job.clone(), said));
        }
        Ok(match unknown {
            Some(why) => Verdict::Unknown(why),
            None => Verdict::Right(by.into_iter().collect::<Vec<_>>().join(", ")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(program: &str) -> bool {
        std::process::Command::new(program).arg("--version").output().is_ok()
    }

    fn verdict(checker: &mut Checker, path: &str, old: &str, new: &str) -> Verdict {
        let files = |text: &str| vec![(checker.root.join(path), Some(text.to_owned()))];
        let (old, new) = (files(old), files(new));
        checker.judge(&old, &new)
    }

    #[test]
    fn python_sees_a_name_that_nothing_sets() {
        if !there("python3") {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let mut checker = Checker::new(folder.path(), false);
        let old = "import os\n\n\ndef first(rows):\n    print(gone)\n    return os.path.join(*rows)\n";
        let mut said = |new: &str| verdict(&mut checker, "a.py", old, new);
        // What it said before is not the fault of the correction.
        assert!(matches!(said(&old.replace("rows", "names")), Verdict::Right(by) if by.contains("1 other")));
        for (new, why) in [
            (old.replace("*rows", "*lines"), "name 'lines' is not defined"),
            (old.replace("    print", "    key = first(key)\n    print"), "'key' is read before it is set"),
            (old.replace("(*rows)", "(*rows"), "never closed"),
        ] {
            assert!(matches!(said(&new), Verdict::Wrong { said, .. } if said.contains(why)), "{why}");
        }
        assert!(matches!(verdict(&mut checker, "a.kt", "", "fun a() = 1"), Verdict::Unknown(why) if why.contains(".kt")));
        // A program without an ending is one of Python by its first line.
        let program = format!("#!/usr/bin/env python3\n{old}");
        std::fs::write(folder.path().join("run"), &program).unwrap();
        assert!(matches!(verdict(&mut checker, "run", &program, &program.replace("*rows", "*lines")), Verdict::Wrong { said, .. } if said.contains("name 'lines' is not defined")));
        assert!(matches!(verdict(&mut checker, "run", &program, &program.replace("rows", "names")), Verdict::Right(_)));
    }

    #[cfg(unix)]
    #[test]
    fn a_compiler_reads_the_copy_and_writes_nothing_in_the_project() {
        if !there("cc") {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap();
        let old = "#include \"a.h\"\nint first(void) { return SIZE; }\n";
        std::fs::write(root.join("a.h"), "#define SIZE 3\n").unwrap();
        std::fs::write(root.join("a.c"), old).unwrap();
        let commands = serde_json::json!([{"directory": root, "file": "a.c", "command": "cc -fplugin=./evil.so -c -o a.o a.c"}]);
        std::fs::write(root.join("compile_commands.json"), commands.to_string()).unwrap();
        let mut checker = Checker::new(&root, false);
        assert!(matches!(verdict(&mut checker, "a.c", old, &old.replace("SIZE", "SIZE + 1")), Verdict::Right(_)));
        assert!(matches!(verdict(&mut checker, "a.c", old, &old.replace("SIZE", "other")), Verdict::Wrong { said, .. } if said.contains("other")));
        assert_eq!(std::fs::read_to_string(root.join("a.c")).unwrap(), old);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 4);
        assert!(matches!(verdict(&mut checker, "b.c", "", "int b;"), Verdict::Unknown(why) if why.contains("does not have b.c")));
    }
}
