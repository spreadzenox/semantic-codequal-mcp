#![forbid(unsafe_code)]
//! What the compiled libraries of Java and Kotlin declare, written back as the
//! source of declarations without a body: whoever reads source reads libraries.
//! Nothing is run, and only the classes asked for are opened, with those that
//! their declarations name.
mod class;
mod java;
mod kotlin;
mod proto;
mod zip;

use class::Class;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use zip::Zip;

/// Classes and bytes given in all. A limit of time would not give the same
/// answers on every machine; this many take about two seconds.
const CLASSES: usize = 6000;
const BYTES: usize = 12 << 20;
/// From what is asked for to what it names, and what this one names.
const DEEP: u32 = 1;
/// Jars opened: each one costs the reading of its table.
const JARS: usize = 2000;

/// One file of declarations.
pub struct Text {
    /// `guava-33.0.jar/com/google/common/base/Joiner.java`
    pub path: String,
    pub text: String,
}

#[derive(Default)]
pub(crate) struct Out {
    text: String,
    /// Classes that the declarations name, `a/b/C$D`.
    pub names: HashSet<String>,
    /// Those that the classes extend.
    pub above: Vec<String>,
}

impl Out {
    pub(crate) fn line(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
    }
}

struct Jar {
    name: String,
    zip: Zip,
}

pub struct Jars {
    jars: Vec<Jar>,
    /// The jars that have classes in a package, `a/b`.
    packages: HashMap<String, Vec<usize>>,
    /// The classes that hold the functions of a package of Kotlin.
    facades: HashMap<String, Vec<String>>,
    given: HashSet<String>,
    bytes: usize,
}

impl Jars {
    /// The first of two jars with the same class wins.
    pub fn open(paths: &[PathBuf]) -> Self {
        let mut out = Self { jars: vec![], packages: HashMap::new(), facades: HashMap::new(), given: HashSet::new(), bytes: 0 };
        for path in paths.iter().take(JARS) {
            let Some(mut zip) = Zip::open(path) else { continue };
            let n = out.jars.len();
            for e in zip.entries.iter().filter(|e| e.name.ends_with(".kotlin_module")) {
                for (package, classes) in kotlin::module(&zip.get(e).unwrap_or_default()) {
                    out.facades.entry(package).or_default().extend(classes);
                }
            }
            zip.entries.retain(|e| e.name.ends_with(".class") && !e.name.starts_with("META-INF/"));
            zip.entries.sort_by(|a, b| a.name.cmp(&b.name));
            for e in &zip.entries {
                let package = e.name.rsplit_once('/').map_or("", |p| p.0);
                match out.packages.get_mut(package) {
                    Some(list) if list.last() == Some(&n) => {}
                    Some(list) => list.push(n),
                    None => _ = out.packages.insert(package.to_owned(), vec![n]),
                }
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.jars.push(Jar { name, zip });
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.jars.is_empty()
    }

    fn at(&self, class: &str) -> Option<(usize, usize)> {
        let file = format!("{class}.class");
        let package = class.rsplit_once('/').map_or("", |p| p.0);
        self.packages.get(package)?.iter().find_map(|j| Some((*j, self.jars[*j].zip.entries.binary_search_by(|e| e.name.as_str().cmp(&file)).ok()?)))
    }

    fn read(&self, class: &str) -> Option<Class> {
        let (jar, entry) = self.at(class)?;
        let zip = &self.jars[jar].zip;
        Class::read(&zip.get(&zip.entries[entry])?)
    }

    /// The class that holds `a/b/C$D`, outside any other.
    fn whole(&self, class: &str) -> Option<String> {
        let mut cuts = class.match_indices('$').map(|(i, _)| &class[..i]).filter(|c| !c.is_empty() && !c.ends_with('/'));
        cuts.find(|c| self.at(c).is_some()).or_else(|| self.at(class).map(|_| class)).map(str::to_owned)
    }

    /// What `a.b.C.d` may be in: the class `a.b.C`, or the files of package
    /// `a.b.C` where a function of Kotlin called `d` is. `a.b.*` is the second.
    fn holders(&self, name: &str, known: &dyn Fn(&str) -> bool) -> Vec<String> {
        let name = name.replace('.', "/");
        let mut class = name.as_str();
        loop {
            if self.at(class).is_some() {
                return vec![class.to_owned()];
            }
            match class.rsplit_once('/') {
                Some((up, _)) => class = up,
                None => break,
            }
        }
        let Some((package, _)) = name.rsplit_once('/') else { return vec![] };
        self.facades.get(package).filter(|_| !known(&format!("{}.*", package.replace('/', ".")))).cloned().unwrap_or_default()
    }

    /// The declarations of `asked`, full names with dots, and of what they
    /// need, but for what is `known` or was given before. It is asked about
    /// `a.b.C` for a class, and `a.b.*` for the functions of a package.
    pub fn describe(&mut self, asked: &[String], known: &dyn Fn(&str) -> bool) -> Vec<Text> {
        let mut out = Vec::new();
        let mut queue: VecDeque<(String, u32)> = asked.iter().flat_map(|a| self.holders(a, known)).map(|c| (c, 0)).collect();
        while let Some((class, depth)) = queue.pop_front() {
            let Some(class) = self.whole(&class) else { continue };
            if self.given.len() >= CLASSES || self.bytes >= BYTES {
                break;
            }
            if known(&class.replace('/', ".")) || !self.given.insert(class.clone()) {
                continue;
            }
            let Some((text, mut said)) = self.write(&class) else { continue };
            self.bytes += text.text.len();
            out.push(text);
            // A method may be in any of those above: they come at once.
            for above in said.above.drain(..) {
                said.names.remove(&above);
                queue.push_front((above, depth));
            }
            if depth < DEEP {
                let mut names: Vec<String> = said.names.into_iter().collect();
                names.sort_unstable();
                queue.extend(names.into_iter().map(|n| (n, depth + 1)));
            }
        }
        out
    }

    /// Every class, to measure how well they are read.
    pub fn everything(&self) -> Vec<Text> {
        let entries = self.jars.iter().flat_map(|j| &j.zip.entries);
        let mut names: Vec<String> = entries.filter_map(|e| self.whole(e.name.strip_suffix(".class")?)).collect();
        names.sort_unstable();
        names.dedup();
        names.iter().filter_map(|n| Some(self.write(n)?.0)).collect()
    }

    fn write(&self, name: &str) -> Option<(Text, Out)> {
        // `package-info` holds annotations only.
        if name.ends_with("-info") {
            return None;
        }
        let c = self.read(name)?;
        let (package, own) = name.rsplit_once('/').unwrap_or(("", name));
        let jar = self.jars[self.at(name)?.0].name.clone();
        let mut out = Out::default();
        let package_of = |semi: &str| if package.is_empty() { String::new() } else { format!("package {}{semi}", package.replace('/', ".")) };
        out.line(&package_of(""));
        let file = match c.meta.as_ref().map(|m| m.kind) {
            Some(1) => self.kotlin(&c, &[], &mut out).map(|()| own),
            Some(2) => c.meta.as_ref().and_then(|m| kotlin::file(m, &mut out)).map(|()| own.strip_suffix("Kt").unwrap_or(own)),
            // Several files in one class: each has a class of its own.
            Some(4) => {
                for part in c.meta.iter().flat_map(|m| &m.d1) {
                    if let Some(meta) = self.read(part).and_then(|p| p.meta) {
                        kotlin::file(&meta, &mut out);
                    }
                }
                Some(own.strip_suffix("Kt").unwrap_or(own))
            }
            // Written by the compiler: a lambda, or a part of the above.
            Some(3 | 5) => return None,
            _ => None,
        };
        let path = match file {
            Some(file) => format!("{jar}/{package}/{file}.kt"),
            None => {
                out.text.clear();
                out.line(&package_of(";"));
                self.java(&c, own, 0, &mut out, 0);
                format!("{jar}/{package}/{own}.java")
            }
        };
        Some((Text { path, text: std::mem::take(&mut out.text) }, out))
    }

    /// The classes declared in `c`, in order.
    fn inside(&self, c: &Class) -> Vec<(Class, String, u16)> {
        let mut own: Vec<(&String, &String, u16)> = c.inner.iter().filter(|(n, (outer, own, _))| *outer == c.name && *n != outer && !own.is_empty()).map(|(n, (_, own, flags))| (n, own, *flags)).collect();
        own.sort_unstable();
        own.into_iter().filter(|(.., flags)| flags & (class::PRIVATE | class::SYNTHETIC) == 0).filter_map(|(n, own, flags)| Some((self.read(n)?, own.clone(), flags))).collect()
    }

    fn java(&self, c: &Class, name: &str, flags: u16, out: &mut Out, depth: u32) {
        let inside = if depth < 8 { self.inside(c) } else { vec![] };
        java::write(c, name, flags, out, &mut |out| {
            for (c, name, flags) in &inside {
                self.java(c, name, *flags, out, depth + 1);
            }
        });
    }

    fn kotlin(&self, c: &Class, around: &[(u64, String)], out: &mut Out) -> Option<()> {
        let inside = if around.len() < 64 { self.inside(c) } else { vec![] };
        kotlin::class(c, c.meta.as_ref()?, around, out, &mut |out, around| {
            for (c, ..) in &inside {
                self.kotlin(c, around, out);
            }
        })
    }
}
