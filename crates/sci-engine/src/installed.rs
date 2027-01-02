//! The packages installed for a project: where they are on this machine.
use sci_jar::Jars;
use sci_resolve::unit::Unit;
use sci_uast::Lang;
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct Installed {
    root: PathBuf,
    /// Directories of packages of Python.
    sites: Vec<PathBuf>,
    /// Directories of the project where a `node_modules` may be.
    nodes: Vec<PathBuf>,
    /// The libraries of Java and Kotlin, opened when a class is asked for.
    jars: OnceCell<RefCell<Jars>>,
}

impl Installed {
    pub fn of(root: &Path, sites: &[PathBuf], units: &[Unit]) -> Self {
        let mut sites = sites.to_vec();
        if units.iter().any(|u| u.lang == Lang::Python) {
            let homes = [".venv", "venv", "env", ".env"].map(|d| root.join(d));
            for home in homes.into_iter().chain(std::env::var_os("VIRTUAL_ENV").map(PathBuf::from)) {
                let versions = std::fs::read_dir(home.join("lib")).into_iter().flatten().flatten();
                let unix = versions.map(|v| v.path().join("site-packages"));
                sites.extend(unix.chain([home.join("Lib/site-packages")]).filter(|d| d.is_dir()));
            }
        }
        let dirs = units.iter().filter(|u| u.path.ends_with("package.json"));
        let dirs: BTreeSet<&str> = dirs.map(|u| u.path.rsplit_once('/').map_or("", |(d, _)| d)).collect();
        let nodes = dirs.into_iter().map(|d| root.join(d).join("node_modules")).filter(|d| d.is_dir());
        Self { nodes: nodes.collect(), root: root.to_owned(), sites, jars: OnceCell::new() }
    }

    /// Declarations of compiled classes, and of what they need.
    pub fn classes(&self, asked: &[String], known: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
        let jars = self.jars.get_or_init(|| RefCell::new(Jars::open(&crate::jars::of(&self.root, &crate::jars::Homes::usual()))));
        jars.borrow_mut().describe(asked, known).into_iter().map(|t| (t.path, t.text)).collect()
    }

    /// Is the package there, with its types?
    pub fn has(&self, lang: Lang, name: &str) -> bool {
        match lang {
            Lang::Python => self.sites.iter().any(|s| {
                s.join(name).join("py.typed").is_file() || s.join(format!("{name}-stubs")).is_dir()
            }),
            Lang::TypeScript => {
                self.nodes.iter().any(|n| n.join(name).is_dir() || n.join("@types").join(name).is_dir())
            }
            _ => false,
        }
    }

    /// Where `home` is once its links are followed, if that is in the project.
    pub fn real(&self, home: &str) -> String {
        let real = || {
            let real = self.root.join(home).canonicalize().ok()?;
            let real = real.strip_prefix(self.root.canonicalize().ok()?).ok()?.to_str()?.replace('\\', "/");
            Some(real)
        };
        real().unwrap_or_else(|| home.to_owned())
    }

    pub fn open(&self, path: &str) -> Option<String> {
        // Packages are often links; what they lead to must be a plain file. Most
        // places asked for are empty: one question to the disk for those.
        let read = |path: PathBuf| {
            path.is_file().then(|| crate::files::read(&path.canonicalize().ok()?).ok())?
        };
        let bytes = if path.ends_with(".py") || path.ends_with(".pyi") {
            self.sites.iter().find_map(|s| read(s.join(path)))
        } else {
            read(self.root.join(path))
        };
        Some(String::from_utf8_lossy(&bytes?).into_owned())
    }
}
